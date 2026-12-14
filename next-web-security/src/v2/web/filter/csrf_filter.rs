//! The `csrf` filter of a chain definition: a synchronizer token for the
//! requests that change state.
//!
//! Apache Shiro has no CSRF filter. This one follows the pattern Spring Security
//! calls the preferred one and the `v1` tree of this crate implements: a token is
//! minted once per session, the application renders it into the form it answers,
//! and a request that changes state has to send it back. A request of another site
//! carries the cookie of the session but cannot read the token out of the page, so
//! it cannot produce the pair.
//!
//! The filter is opt-in: a chain definition names `csrf`, and no chain carries it
//! unless the application asks for it.

use std::ops::{Deref, DerefMut};

use next_web_core::{
    Named, Required,
    any::AnyValue,
    async_trait,
    http::{HttpMethod, HttpRequest, HttpResponse, StatusCode},
};
use rand::{RngCore, thread_rng};
use tracing::error;

use crate::{
    core::{session::SessionValue, util::web::WebUtils},
    web::filter::{
        access_control_filter::{AccessControlFilter, AccessControlFilterExt},
        advice_filter::AdviceFilterExt,
        once_per_request_filter::OncePerRequestFilter,
        path_matching_filter::{PathMatchingFilter, PathMatchingFilterExt},
    },
};

/// The filter that requires a CSRF token on the requests that change state.
///
/// The token lives in the session, under
/// [`CsrfFilter::SESSION_ATTRIBUTE_NAME`], and is minted the first time a request
/// with a session runs the filter. It is also written to the request under
/// [`CsrfFilter::TOKEN_ATTRIBUTE_NAME`], which is how the route handler — or the
/// template that renders the form — reads the value to send back.
///
/// A request that changes state is one of anything but `GET`, `HEAD`, `TRACE` and
/// `OPTIONS`; it has to present the token in the header named by
/// [`CsrfFilter::get_header_name`] or in the parameter named by
/// [`CsrfFilter::get_parameter_name`]. A request without the token, with a token
/// of another session, or with a token whose length differs, is answered with
/// `403` and the chain stops there. The comparison is constant time, so the answer
/// does not say how much of the token was right.
///
/// A request that carries **no session** is let through, and that is deliberate:
/// a browser attaches a session cookie by itself, which is what a cross-site
/// request exploits, while a request without one has no credential to abuse — it
/// is anonymous as far as the application is concerned. The consequence is that a
/// form which starts the session — a login form — is not covered by this filter;
/// the `SameSite=Lax` of the session cookie is what keeps such a form from being
/// posted by another site.
///
/// The filter never creates a session: a request that arrives without one leaves
/// without one, so naming `csrf` does not defeat a chain that also names
/// `noSessionCreation`.
#[derive(Clone)]
pub struct CsrfFilter {
    header_name: String,
    parameter_name: String,
    token_length: usize,

    access_control_filter: AccessControlFilter,
}

impl CsrfFilter {
    /// The header a request presents the token in, by default:
    /// `X-CSRF-TOKEN`.
    pub const DEFAULT_HEADER_NAME: &'static str = "X-CSRF-TOKEN";
    /// The request parameter a form presents the token in, by default: `_csrf`.
    pub const DEFAULT_PARAMETER_NAME: &'static str = "_csrf";
    /// The number of random bytes in a token, by default: `32`, which is written
    /// as 64 hexadecimal characters.
    pub const DEFAULT_TOKEN_LENGTH: usize = 32;

    /// The session attribute the token is kept under.
    ///
    /// The name is fixed rather than derived from the type, so a token survives a
    /// refactor of the filter and a store that is read by another process holds a
    /// key an operator can recognize.
    pub const SESSION_ATTRIBUTE_NAME: &'static str = "next_web_security.v2.csrf_token";

    /// The request attribute the token is exposed under.
    ///
    /// A route handler reads it to render the token into the form it answers:
    /// `request.get_attribute(CsrfFilter::TOKEN_ATTRIBUTE_NAME)`.
    pub const TOKEN_ATTRIBUTE_NAME: &'static str = "next_web_security.v2.csrf_token.request";

    /// Returns the header a request presents the token in.
    pub fn get_header_name(&self) -> &str {
        &self.header_name
    }

    /// Sets the header a request presents the token in.
    ///
    /// # Arguments
    ///
    /// * `header_name` - The name of the header, matched without regard to case.
    pub fn set_header_name<S: Into<String>>(&mut self, header_name: S) {
        self.header_name = header_name.into();
    }

    /// Returns the request parameter a form presents the token in.
    pub fn get_parameter_name(&self) -> &str {
        &self.parameter_name
    }

    /// Sets the request parameter a form presents the token in.
    ///
    /// # Arguments
    ///
    /// * `parameter_name` - The name of the parameter.
    pub fn set_parameter_name<S: Into<String>>(&mut self, parameter_name: S) {
        self.parameter_name = parameter_name.into();
    }

    /// Returns the number of random bytes in a token.
    pub fn get_token_length(&self) -> usize {
        self.token_length
    }

    /// Sets the number of random bytes in a token.
    ///
    /// The value is read when a token is minted; a token that already exists keeps
    /// its length, because the token of a session is not replaced by this call.
    ///
    /// # Arguments
    ///
    /// * `token_length` - The number of bytes, which is written as twice as many
    ///   hexadecimal characters. A value below `16` weakens the token.
    pub fn set_token_length(&mut self, token_length: usize) {
        self.token_length = token_length;
    }

    /// Returns whether a method of a request is one that changes state.
    ///
    /// The safe methods are `GET`, `HEAD`, `TRACE` and `OPTIONS`; every other
    /// method is protected, which is the rule Spring Security applies and the one
    /// the REST semantics of an application expect.
    ///
    /// # Arguments
    ///
    /// * `method` - The method of the request.
    pub fn is_protected_method(method: &HttpMethod) -> bool {
        !matches!(
            *method,
            HttpMethod::GET | HttpMethod::HEAD | HttpMethod::TRACE | HttpMethod::OPTIONS
        )
    }

    /// Returns a token of the configured length, written in hexadecimal.
    fn mint_token(&self) -> String {
        let mut bytes = vec![0u8; self.token_length.max(1)];
        thread_rng().fill_bytes(&mut bytes);

        hex::encode(bytes)
    }

    /// Returns the token the request presents, when it presents one.
    ///
    /// A header is what a script sends, a query parameter is what a client that
    /// cannot set a header sends, and a field of a urlencoded body is what a plain
    /// form sends. The body is only read when the layer of the application
    /// buffered it, which is what makes the third form work for a form and keeps a
    /// streamed payload out of memory.
    ///
    /// # Arguments
    ///
    /// * `request` - The request whose token is read.
    fn presented_token(&self, request: &dyn HttpRequest) -> Option<String> {
        if let Some(token) = request.header(&self.header_name) {
            return Some(token.to_string());
        }

        let from_query = request.parameters().and_then(|parameters| {
            parameters
                .into_iter()
                .find(|(name, _)| name == self.parameter_name.as_str())
                .map(|(_, value)| value.into_owned())
        });

        if from_query.is_some() {
            return from_query;
        }

        let is_form = request.header("content-type").is_some_and(|content_type| {
            content_type
                .to_ascii_lowercase()
                .starts_with(next_web_core::http::FORM_URLENCODED)
        });

        if !is_form {
            return None;
        }

        let body = request.body_bytes()?;

        next_web_core::http::form_parameters(body)
            .into_iter()
            .find(|(name, _)| name == self.parameter_name.as_str())
            .map(|(_, value)| value.into_owned())
    }

    /// Compares two tokens without letting the time it takes say how they differ.
    ///
    /// A token the caller did not present is `None`, and a token of another length
    /// is refused before any byte is compared: the length of a token is public — it
    /// is the same for every token of the application — and comparing it does not
    /// leak the value.
    ///
    /// # Arguments
    ///
    /// * `expected` - The token of the session.
    /// * `presented` - The token of the request, when it carries one.
    fn tokens_match(expected: &str, presented: Option<&str>) -> bool {
        let Some(presented) = presented else {
            return false;
        };

        let expected = expected.as_bytes();
        let presented = presented.as_bytes();

        if expected.len() != presented.len() {
            return false;
        }

        let mut difference = 0u8;
        for (expected, presented) in expected.iter().zip(presented) {
            difference |= expected ^ presented;
        }

        difference == 0
    }
}

#[async_trait]
impl AccessControlFilterExt for CsrfFilter {
    async fn is_access_allowed(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        _mapped_value: Option<AnyValue>,
    ) -> bool {
        // The token is only minted for a request that already carries a session:
        // a request without one has no credential a browser would attach by
        // itself, so there is nothing for another site to ride on. Creating the
        // session here would also defeat a chain that names `noSessionCreation`.
        let subject = WebUtils::get_subject(request, response).await;
        let Some(session) = subject.get_session().cloned() else {
            return true;
        };

        let token = match session.get_attribute(Self::SESSION_ATTRIBUTE_NAME).await {
            Ok(Some(SessionValue::String(token))) if !token.is_empty() => token,
            Ok(_) => {
                let token = self.mint_token();

                if let Err(error) = session
                    .set_attribute(
                        Self::SESSION_ATTRIBUTE_NAME,
                        SessionValue::String(token.clone()),
                    )
                    .await
                {
                    // A token that cannot be stored cannot be checked later, so the
                    // request is refused rather than served without protection.
                    error!("Failed to store the CSRF token of the session: {error}");

                    return false;
                }

                token
            }
            Err(error) => {
                error!("Failed to read the CSRF token of the session: {error}");

                return false;
            }
        };

        // The token is read before the request is written to: the value borrows
        // from the request, and the attribute is what the handler will read.
        let presented = self.presented_token(request);

        request.set_attribute(Self::TOKEN_ATTRIBUTE_NAME, AnyValue::String(token.clone()));

        if !Self::is_protected_method(&request.method()) {
            return true;
        }

        Self::tokens_match(&token, presented.as_deref())
    }

    async fn on_access_denied(
        &self,
        _request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        _mapped_value: Option<AnyValue>,
    ) -> bool {
        response.set_status_code(StatusCode::FORBIDDEN);
        response.set_body(b"Invalid CSRF token".to_vec());

        false
    }
}

#[async_trait]
impl AdviceFilterExt for CsrfFilter {
    async fn pre_handle(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        ext: Option<&dyn PathMatchingFilterExt>,
    ) -> bool {
        <Self as Required<PathMatchingFilter>>::get_object(self)
            .pre_handle(request, response, ext)
            .await
    }
}

impl Required<OncePerRequestFilter> for CsrfFilter {
    fn get_object(&self) -> &OncePerRequestFilter {
        &self.access_control_filter.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut OncePerRequestFilter {
        &mut self.access_control_filter.path_matching_filter
    }
}

impl Required<PathMatchingFilter> for CsrfFilter {
    fn get_object(&self) -> &PathMatchingFilter {
        &self.access_control_filter.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut PathMatchingFilter {
        &mut self.access_control_filter.path_matching_filter
    }
}

impl Named for CsrfFilter {
    fn name(&self) -> &str {
        "CsrfFilter"
    }
}

impl Deref for CsrfFilter {
    type Target = AccessControlFilter;

    fn deref(&self) -> &Self::Target {
        &self.access_control_filter
    }
}

impl DerefMut for CsrfFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.access_control_filter
    }
}

impl Default for CsrfFilter {
    fn default() -> Self {
        Self {
            header_name: Self::DEFAULT_HEADER_NAME.to_string(),
            parameter_name: Self::DEFAULT_PARAMETER_NAME.to_string(),
            token_length: Self::DEFAULT_TOKEN_LENGTH,
            access_control_filter: Default::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use next_web_core::http::HttpMethod;

    use super::CsrfFilter;

    #[test]
    fn the_safe_methods_are_the_ones_that_do_not_change_state() {
        for method in [
            HttpMethod::GET,
            HttpMethod::HEAD,
            HttpMethod::TRACE,
            HttpMethod::OPTIONS,
        ] {
            assert!(
                !CsrfFilter::is_protected_method(&method),
                "{method} is a safe method"
            );
        }

        for method in [
            HttpMethod::POST,
            HttpMethod::PUT,
            HttpMethod::PATCH,
            HttpMethod::DELETE,
        ] {
            assert!(
                CsrfFilter::is_protected_method(&method),
                "{method} changes state and has to carry the token"
            );
        }
    }

    #[test]
    fn a_token_matches_only_itself() {
        assert!(CsrfFilter::tokens_match("abc", Some("abc")));
        assert!(!CsrfFilter::tokens_match("abc", Some("abd")));
        assert!(!CsrfFilter::tokens_match("abc", Some("ab")));
        assert!(!CsrfFilter::tokens_match("abc", Some("")));
        assert!(
            !CsrfFilter::tokens_match("abc", None),
            "a request without a token is refused"
        );
    }

    #[test]
    fn a_minted_token_has_the_configured_length_and_is_not_repeated() {
        let mut filter = CsrfFilter::default();

        let first = filter.mint_token();
        let second = filter.mint_token();

        assert_eq!(first.len(), CsrfFilter::DEFAULT_TOKEN_LENGTH * 2);
        assert_ne!(first, second, "every token is minted from new randomness");

        filter.set_token_length(16);
        assert_eq!(filter.mint_token().len(), 32);
    }

    #[test]
    fn the_defaults_are_the_ones_a_chain_expects() {
        let filter = CsrfFilter::default();

        assert_eq!(filter.get_header_name(), "X-CSRF-TOKEN");
        assert_eq!(filter.get_parameter_name(), "_csrf");
        assert_eq!(filter.get_token_length(), 32);
    }
}
