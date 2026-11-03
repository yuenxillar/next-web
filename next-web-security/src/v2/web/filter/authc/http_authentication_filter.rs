use std::{collections::HashSet, sync::Arc};

use next_web_core::http::StatusCode;
use next_web_core::{
    async_trait,
    http::{HttpRequest, HttpResponse},
};
use tracing::debug;

use crate::{
    core::{authc::authentication_token::AuthenticationToken, util::object::Object},
    web::filter::{
        access_control_filter::AccessControlFilterExt,
        authc::authenticating_filter::{AuthenticatingFilter, AuthenticatingFilterExt},
    },
};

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

    pub fn get_application_name(&self) -> &str {
        &self.application_name
    }

    pub fn set_application_name(&mut self, application_name: impl ToString) {
        self.application_name = application_name.to_string();
    }

    pub fn get_authc_scheme(&self) -> Option<&str> {
        self.authc_scheme.as_deref()
    }

    pub fn set_authc_scheme(&mut self, authc_scheme: impl ToString) {
        self.authc_scheme = Some(authc_scheme.to_string());
    }

    pub fn get_authz_scheme(&self) -> Option<&str> {
        self.authz_scheme.as_deref()
    }

    pub fn set_authz_scheme(&mut self, authz_scheme: impl ToString) {
        self.authz_scheme = Some(authz_scheme.to_string());
    }

    pub fn get_authenticating_filter(&self) -> &AuthenticatingFilter {
        &self.authenticating_filter
    }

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

    pub fn is_login_request(&self, request: &dyn HttpRequest, response: &dyn HttpResponse) -> bool {
        self.is_login_attempt(request, response)
    }

    pub fn is_login_attempt(
        &self,
        request: &dyn HttpRequest,
        _response: &dyn HttpResponse,
    ) -> bool {
        let authz_header = self.get_authz_header(request);
        match authz_header {
            Some(h) => h.to_ascii_lowercase().starts_with(
                &self
                    .get_authz_scheme()
                    .unwrap_or_default()
                    .to_ascii_lowercase(),
            ),
            None => false,
        }
    }

    pub fn get_authz_header(&self, request: &dyn HttpRequest) -> Option<String> {
        request
            .header(Self::AUTHORIZATION_HEADER)
            .map(ToString::to_string)
    }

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
        let auth_tokens = authorization_header.split(" ").collect::<Vec<&str>>();
        if auth_tokens.len() < 2 {
            return None;
        }

        Some(ext.get_principals_and_credentials(auth_tokens[0], auth_tokens[1]))
    }
}

#[async_trait]
impl AccessControlFilterExt for HttpAuthenticationFilter {
    async fn is_access_allowed(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<Object>,
    ) -> bool {
        let http_method = request.method().to_string().to_uppercase();

        let methods =
            self.http_methods_from_options(mapped_value.as_ref().and_then(|v| v.as_list_str()));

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
        _mapped_value: Option<Object>,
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

pub trait HttpAuthenticationFilterExt {
    fn get_principals_and_credentials(&self, scheme: &str, value: &str) -> Vec<String>;
}
