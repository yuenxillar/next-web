//! The base of the filters that log a subject in: Apache Shiro's
//! `AuthenticatingFilter`.
//!
//! The filter builds the token a concrete filter asks for, hands it to the
//! subject, and translates the outcome — a failed login is reported to the
//! concrete filter, a successful one installs the subject as the current subject
//! of the call. The port does not register the type under a name; `authc`,
//! `authcBasic` and `authcBearer` are built on it.

use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
};

use next_web_core::{
    any::AnyValue,
    async_trait,
    error::BoxError,
    http::{HttpRequest, HttpResponse},
};

use crate::{
    core::{
        authc::{
            AuthenticationError, authentication_token::AuthenticationToken,
            username_password_token::UsernamePasswordToken,
        },
        subject::Subject,
    },
    web::filter::{
        access_control_filter::AccessControlFilterExt,
        authc::{
            authentication_filter::AuthenticationFilter,
            http_authentication_filter::HttpAuthenticationFilterExt,
        },
    },
};

/// The filter that performs a login for the concrete filter.
///
/// Apache Shiro's `AuthenticatingFilter`. The type is the middle of the
/// authentication filters: it knows how to run a login and how to leave the
/// decision to the filter it extends, and it delegates the token, the success and
/// the failure to [`AuthenticatingFilterExt`].
///
/// A request is allowed when the subject is authenticated, and, for a path whose
/// configuration names `permissive`, also when the request is not an attempt to
/// log in. The permissive marker therefore lets an anonymous request through on a
/// path that would otherwise require authentication — it is not a way to require
/// authentication more strictly.
#[derive(Clone)]
pub struct AuthenticatingFilter {
    authentication_filter: AuthenticationFilter,
}

impl AuthenticatingFilter {
    const PERMISSIVE: &str = "permissive";

    /// Logs the subject of the request in with the token the filter builds.
    ///
    /// The token comes from
    /// [`AuthenticatingFilterExt::create_token`], is handed to the subject, and
    /// the outcome is reported to the same extension: a success installs the
    /// subject as the current subject of the call and goes to `on_login_success`; a
    /// failure goes to `on_login_failure`; an error of `on_login_success` is
    /// reported as a failure as well. A failure of the session store during the
    /// login — rather than a rejected credential — is not a login failure: the
    /// response becomes `500` and the login reports `false`.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served.
    /// * `response` - The response of the request.
    /// * `authenticating_filter_ext` - The concrete filter that supplies the token
    ///   and answers the outcome.
    ///
    /// # Errors
    ///
    /// A rejected credential is not an error: it is reported as `Ok(false)` after
    /// `on_login_failure` has answered. Nothing on this path fails, so the
    /// `Result` is `Ok` for every implementation in this tree, and the type is
    /// kept for the signature of the filters that extend this one.
    pub async fn execute_login(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        authenticating_filter_ext: &dyn AuthenticatingFilterExt,
    ) -> Result<bool, BoxError> {
        let token = authenticating_filter_ext
            .create_token(request, response)
            .await;
        // let token = match authentication_token {
        //     Some(token) => token,
        //     None => return Err("create_token method implementation returned none. A valid non-null AuthenticationToken
        //             must be created in order to execute a login attempt.".into())
        // };

        let mut subject = self
            .authentication_filter
            .access_control_filter
            .get_subject(request, response)
            .await;

        if let Err(error) = subject.login(token.as_ref(), request, response).await {
            if matches!(error, AuthenticationError::Session(_)) {
                tracing::error!(%error, "Session operation failed during authentication");
                response.set_status_code(next_web_core::http::StatusCode::INTERNAL_SERVER_ERROR);
                return Ok(false);
            }
            return Ok(authenticating_filter_ext
                .on_login_failure(token.as_ref(), &error, request, response)
                .await);
        }

        crate::core::subject::subject_context_holder::replace_current_subject(Arc::from(
            next_web_core::clone_box(subject.as_ref()),
        ));
        let result = authenticating_filter_ext
            .on_login_success(token.as_ref(), subject.as_mut(), request, response)
            .await;

        match result {
            Ok(result) => Ok(result),
            Err(error) => Ok(authenticating_filter_ext
                .on_login_failure(token.as_ref(), &error, request, response)
                .await),
        }
    }

    /// Returns the host the request names in its URI.
    ///
    /// The host of an absolute request URI, which is [`None`] for the origin-form
    /// request a browser sends: it carries no host, and the `Host` header is not
    /// read here. The host is recorded in the token, for a realm that audits where
    /// a login came from.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served.
    pub fn get_host<'a>(&'a self, request: &'a dyn HttpRequest) -> Option<&'a str> {
        request.host()
    }

    /// Builds the token of a login from a user name and a password.
    ///
    /// The host of the request and the remember-me flag of the submission are
    /// taken from the request, and the token is the one of the port, a
    /// [`UsernamePasswordToken`].
    ///
    /// # Arguments
    ///
    /// * `username` - The user name the client submitted.
    /// * `password` - The password the client submitted.
    /// * `request` - The request being served.
    /// * `response` - The response of the request.
    /// * `authenticating_filter_ext` - The concrete filter, asked whether the
    ///   submission asked to be remembered.
    pub fn create_token<S: ToString>(
        &self,
        username: S,
        password: S,
        request: &dyn HttpRequest,
        _response: &dyn HttpResponse,
        authenticating_filter_ext: &dyn AuthenticatingFilterExt,
    ) -> Arc<dyn AuthenticationToken> {
        let host = self.get_host(request);
        self.create_username_password_token(
            username.to_string(),
            password.to_string(),
            authenticating_filter_ext.is_remember_me(request),
            host,
        )
    }

    /// Builds a [`UsernamePasswordToken`] from the values it is given.
    ///
    /// # Arguments
    ///
    /// * `username` - The user name of the token.
    /// * `password` - The password of the token.
    /// * `remember_me` - Whether the subject asked to be remembered after the
    ///   session ends.
    /// * `host` - The host of the request, when it names one.
    pub fn create_username_password_token(
        &self,
        username: String,
        password: String,
        remember_me: bool,
        host: Option<&str>,
    ) -> Arc<dyn AuthenticationToken> {
        Arc::new(UsernamePasswordToken::new(
            username,
            password,
            remember_me,
            host.map(ToString::to_string),
        ))
    }

    /// Returns whether the configuration of the path marks the filter permissive.
    ///
    /// The marker is the word `permissive` among the values of the path
    /// configuration, compared exactly: a configuration that names `permissive`
    /// reports `true`, while one that spells it `Permissive` does not. A permissive
    /// filter lets an anonymous request through — see the note on the type about
    /// what that means for a path that also requires authentication.
    ///
    /// # Arguments
    ///
    /// * `mapped_value` - The configuration of the matched path.
    pub fn is_permissive(&self, mapped_value: Option<&AnyValue>) -> bool {
        if let Some(mut value) = mapped_value.and_then(AnyValue::as_str_iter) {
            return value.any(|item| item == Self::PERMISSIVE);
        }

        false
    }

    // pub fn clean_up(&self, )
}

#[async_trait]
impl AccessControlFilterExt for AuthenticatingFilter {
    async fn is_access_allowed(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        let is_permissive = self.is_permissive(mapped_value.as_ref());
        self.authentication_filter
            .is_access_allowed(request, response, mapped_value)
            .await
            || (!self.is_login_request(request, response) && is_permissive)
    }

    fn is_login_request(&self, request: &dyn HttpRequest, response: &dyn HttpResponse) -> bool {
        // The login request is the one the access control filter of this filter
        // was configured to answer: its login URL against the path of the
        // request.
        self.authentication_filter
            .access_control_filter
            .is_login_request(request, response)
    }
}

/// The parts of a login that the concrete filter supplies.
///
/// Apache Shiro's abstract methods of `AuthenticatingFilter`, as a trait: the
/// token a request carries, and what the filter does with the outcome. The
/// defaults treat a success as "continue the chain" and a failure as "stop here",
/// so a filter that only builds a token needs to implement one method.
#[allow(unused_variables)]
#[async_trait]
pub trait AuthenticatingFilterExt: Send + Sync {
    /// Builds the token of the login from the request.
    ///
    /// The method cannot report that the request carries no credentials: a
    /// request that has none yields a token with empty values, which the realm
    /// rejects, so the failure is decided by the realm rather than here.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served.
    /// * `response` - The response of the request.
    async fn create_token(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) -> Arc<dyn AuthenticationToken>;

    /// Runs after the subject was logged in.
    ///
    /// Returns whether the request may continue through the chain. The default
    /// reports `true`; a filter that has answered the request itself — the form
    /// filter redirects to the success URL — reports `false` so the chain stops.
    ///
    /// # Arguments
    ///
    /// * `token` - The token the login used.
    /// * `subject` - The subject, now authenticated.
    /// * `request` - The request being served.
    /// * `response` - The response of the request.
    ///
    /// # Errors
    ///
    /// An error is reported to [`Self::on_login_failure`], as if the login had
    /// been rejected.
    async fn on_login_success(
        &self,
        token: &dyn AuthenticationToken,
        subject: &mut dyn Subject,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) -> Result<bool, AuthenticationError> {
        Ok(true)
    }

    /// Answers a login that was rejected.
    ///
    /// Returns whether the request may continue through the chain. The default
    /// reports `false`, which ends the request without an answer of its own — a
    /// client of a filter that keeps the default and writes nothing sees an empty
    /// response. The form filter reports `true` so the login page renders with the
    /// error.
    ///
    /// # Arguments
    ///
    /// * `token` - The token the login used.
    /// * `error` - The reason the login was rejected.
    /// * `request` - The request being served.
    /// * `response` - The response of the request.
    async fn on_login_failure(
        &self,
        token: &dyn AuthenticationToken,
        error: &AuthenticationError,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) -> bool {
        false
    }

    /// Returns whether the submission asked to be remembered.
    ///
    /// The default reports `false`, so a token built by such a filter is not
    /// remembered after the session ends.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served.
    fn is_remember_me(&self, request: &dyn HttpRequest) -> bool {
        false
    }

    /// Returns the filter that decodes the credentials of an HTTP scheme.
    ///
    /// The Basic and Bearer filters return themselves, because they are the ones
    /// that know their scheme; the default is [`None`], which makes the HTTP
    /// filter build a token from empty credentials.
    fn get_http_authentication_filter_ext(&self) -> Option<&dyn HttpAuthenticationFilterExt> {
        None
    }
}

impl Deref for AuthenticatingFilter {
    type Target = AuthenticationFilter;

    fn deref(&self) -> &Self::Target {
        &self.authentication_filter
    }
}

impl DerefMut for AuthenticatingFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.authentication_filter
    }
}

impl Default for AuthenticatingFilter {
    fn default() -> Self {
        Self {
            authentication_filter: Default::default(),
        }
    }
}
