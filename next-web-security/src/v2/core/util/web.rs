//! The helpers that read a request and write a response.
//!
//! Apache Shiro's `WebUtils`: a facade of static helpers over the servlet
//! request and response. Here the two are the traits of `next_web_core::http`,
//! so a helper works whatever server the application runs on.

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;

use next_web_core::any::AnyValue;
use next_web_core::http::HttpMethod;
use next_web_core::http::{HttpRequest, HttpResponse};

use crate::core::subject::Subject;
use crate::core::subject::support::default_subject_context::DefaultSubjectContext;
use crate::core::util::redirect_view::RedirectView;
use crate::web::subject::support::web_delegating_subject::{
    DEFAULT_WEB_DELEGATING_SUBJECT_KEY, WebDelegatingSubject,
};

/// The helpers that read a request and write a response.
///
/// Apache Shiro's `WebUtils`. The type has no state and no instance is needed:
/// it exists so the helpers are reachable under one name, the way `WebUtils` is
/// in Shiro. Every helper that writes to a response writes the whole redirect,
/// including the status line, so the caller must not write the response after
/// it.
pub struct WebUtils;

impl WebUtils {
    /// The request attribute that records that the identity of a request was
    /// removed, so a remember-me cookie is not written again on the way out.
    ///
    /// The name is the one Apache Shiro uses for the same attribute.
    pub const IDENTITY_REMOVED_KEY: &'static str = "shiroIdentityRemoved";

    /// The session attribute the URL of an interrupted request is kept under.
    ///
    /// The store is the session of the framework — the `NEXT_SESSION` cookie of
    /// Next Web — rather than the session of the subject: a client that has not
    /// logged in yet has no subject session, and the request that asks it to log
    /// in is exactly the one that has to be remembered.
    pub const SAVED_REQUEST_KEY: &'static str = "next_web_security.v2.saved_request";

    /// Returns the URL of the request: its path, followed by its query string
    /// when it has one.
    ///
    /// A run of leading slashes is collapsed to one, so `//orders` and
    /// `/orders` give the same URL. Nothing else is normalized: the path is not
    /// decoded and no `..` segment is resolved, so the result is the URL the
    /// client sent, not a canonical form of it.
    ///
    /// # Arguments
    ///
    /// * `req` - The request to read.
    pub fn get_request_url(req: &mut dyn HttpRequest) -> String {
        let path = req.path();
        let mut request_url = String::with_capacity(path.len() + 8);

        // Remove the duplicate leading slashes without indexing into the string:
        // a path whose first segment starts with a multi-byte character has no
        // character boundary at byte one, and `//host` is a URL of another host
        // rather than a path of this application.
        if path.starts_with('/') {
            request_url.push('/');
        }
        request_url.push_str(path.trim_start_matches('/'));

        // Append the query string when the request carries one.
        if let Some(query) = req.query() {
            request_url.push('?');
            request_url.push_str(query);
        }

        request_url
    }

    /// Remembers where the client was going, so the login can send it back.
    ///
    /// Only a `GET` is remembered: a request that changes state is not replayed
    /// after the login, because the change it makes would be made a second time.
    /// The address of the application root is not remembered either — it is where
    /// a client lands anyway.
    ///
    /// The URL is stored in the session of the framework. A request whose chain
    /// names `noSessionCreation` has asked that no session be opened, so it
    /// stores nothing and the login falls back to the success URL.
    ///
    /// # Arguments
    ///
    /// * `req` - The request that is being interrupted by the login.
    pub fn save_request(req: &mut dyn HttpRequest) {
        if !matches!(req.method(), HttpMethod::GET) {
            return;
        }

        // The switch of the subject context is set by `noSessionCreation`. The
        // session of the framework is not the session of the subject, so the
        // switch has to be read here as well: otherwise a chain that asked for
        // no session would still get a `NEXT_SESSION` cookie on its way out.
        if matches!(
            req.get_attribute(DefaultSubjectContext::SESSION_CREATION_ENABLED),
            Some(AnyValue::Boolean(false))
        ) {
            return;
        }

        let url = Self::get_request_url(req);

        if url.is_empty() || url == "/" {
            return;
        }

        if let Some(session) = req.session_mut(true) {
            session.set_attribute(Self::SAVED_REQUEST_KEY, AnyValue::String(url));
        }
    }

    /// Returns the URL of the request the login interrupted, and forgets it.
    ///
    /// A URL that is not a path of this application is dropped when it is read,
    /// whatever wrote it: a value that names another host would turn the login
    /// into an open redirect, and a control character would be a header
    /// injection. A browser reads `/\host` as another host too, so a backslash
    /// after the leading slash is refused as well.
    ///
    /// # Arguments
    ///
    /// * `req` - The request that is being served after the login.
    pub fn take_saved_request(req: &mut dyn HttpRequest) -> Option<String> {
        let saved = req
            .session()
            .and_then(|session| session.attribute(Self::SAVED_REQUEST_KEY))
            .and_then(AnyValue::as_str)
            .map(str::to_string);

        let saved = saved?;

        if let Some(session) = req.session_mut(false) {
            session.remove_attribute(Self::SAVED_REQUEST_KEY);
        }

        let is_local = saved.starts_with('/')
            && !saved.starts_with("//")
            && !saved.starts_with("/\\")
            && !saved.chars().any(char::is_control);

        is_local.then_some(saved)
    }

    /// Sends the client back where the login came from, or to `fallback_url`.
    ///
    /// A recorded URL wins over everything else and is answered as an absolute
    /// path with a 302, whatever the method of the login request. It is taken out
    /// of the session as it is read, so a second login of the same client does
    /// not return to a page it already reached.
    ///
    /// A login the client started on its own has nothing recorded. A `GET`
    /// request is then redirected to its own URL, taken as absolute; any other
    /// method is redirected to `fallback_url`, taken as relative to the context
    /// path of the application. Both answers are a 302.
    ///
    /// # Arguments
    ///
    /// * `req` - The request being served, and the one the redirect is built
    ///   from.
    /// * `resp` - The response the redirect is written to.
    /// * `fallback_url` - Where to send a request that has no URL to return to.
    pub fn redirect_to_saved_request(
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
        fallback_url: &str,
    ) {
        // The saved URL already carries the path of the application, so it is
        // answered as an absolute one; prefixing the context path again would
        // double it.
        if let Some(saved) = Self::take_saved_request(req) {
            Self::issue_redirect_with_params_and_context_elative(
                req, resp, &saved, None, false, true,
            );

            return;
        }

        let mut success_url = None;
        let mut context_relative = true;
        if let HttpMethod::GET = req.method() {
            success_url = Some(Self::get_request_url(req));
            context_relative = false;
        }

        if success_url.is_none() {
            success_url = Some(fallback_url.to_string());
        }
        Self::issue_redirect_with_params_and_context_elative(
            req,
            resp,
            &success_url.unwrap_or_default(),
            None,
            context_relative,
            true,
        );
    }

    /// Sends the client to the given URL without query parameters.
    ///
    /// The URL is taken as relative to the context path of the application and
    /// answered with a 302, the combination every client understands. See
    /// [`WebUtils::issue_redirect_with_params_and_context_elative`] for the
    /// options.
    ///
    /// # Arguments
    ///
    /// * `req` - The request being served; its context path prefixes a `url`
    ///   that starts with `/`.
    /// * `resp` - The response the redirect is written to.
    /// * `url` - The path to send the client to.
    pub fn issue_redirect(req: &mut dyn HttpRequest, resp: &mut dyn HttpResponse, url: &str) {
        Self::issue_redirect_with_params_and_context_elative(req, resp, url, None, true, true);
    }

    /// Sends the client to the given URL with the given query parameters.
    ///
    /// The parameters are encoded and appended to the query string of the URL,
    /// ahead of any anchor. A key that already occurs in `url` is appended again
    /// rather than replaced, so the resulting query carries both values.
    ///
    /// # Arguments
    ///
    /// * `req` - The request being served; its context path prefixes a `url`
    ///   that starts with `/`.
    /// * `res` - The response the redirect is written to.
    /// * `url` - The path to send the client to.
    /// * `query_params` - The parameters to append, or [`None`] for none.
    pub fn issue_redirect_with_params(
        req: &mut dyn HttpRequest,
        res: &mut dyn HttpResponse,
        url: &str,
        query_params: Option<HashMap<String, String>>,
    ) {
        Self::issue_redirect_with_params_and_context_elative(
            req,
            res,
            url,
            query_params,
            true,
            true,
        );
    }

    /// Sends the client to the given URL with every option spelled out.
    ///
    /// Builds a [`RedirectView`] and renders it into the response, so the rules
    /// documented there apply: the query parameters are encoded and appended
    /// after the query the URL already has, an anchor stays at the end, and a
    /// context-relative URL is prefixed with the context path of the request.
    ///
    /// The URL is not validated. A `url` that a caller takes from a request
    /// parameter makes the endpoint an open redirect, so a caller that accepts
    /// one must check that it is a path of this application: it starts with a
    /// single `/`, and not with `//` or `/\`, which a browser reads as another
    /// host.
    ///
    /// # Arguments
    ///
    /// * `req` - The request being served.
    /// * `resp` - The response the redirect is written to.
    /// * `url` - The URL to send the client to.
    /// * `query_params` - The parameters to append, or [`None`] for none.
    /// * `context_relative` - Whether a `url` that starts with `/` is a path
    ///   under the context of the application instead of a path from the root
    ///   of the host.
    /// * `http10_compatible` - Whether to answer 302, which every client
    ///   understands, instead of letting the response choose the status.
    pub fn issue_redirect_with_params_and_context_elative(
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
        url: &str,
        query_params: Option<HashMap<String, String>>,
        context_relative: bool,
        http10_compatible: bool,
    ) {
        let view = RedirectView::with_url_context_and_http(
            url.to_owned(),
            context_relative,
            http10_compatible,
        );
        view.render_merged_output_model(query_params, req, resp);
    }

    /// Returns the value of a request parameter, trimmed, when the request
    /// carries it.
    ///
    /// The value is trimmed but not decoded: the request hands out the parameter
    /// as it arrived, and percent-decoding is left to the caller that needs the
    /// decoded form. The result borrows from the request, so it lives no longer
    /// than `req`.
    ///
    /// # Arguments
    ///
    /// * `req` - The request to read.
    /// * `name` - The name of the parameter.
    pub fn get_clean_param<'a>(req: &'a dyn HttpRequest, name: &str) -> Option<&'a str> {
        req.parameter(name).map(|s| s.trim())
    }

    /// Returns whether a request parameter is one of the spellings of true.
    ///
    /// A parameter that is absent, empty, or spelled otherwise is false. Nothing
    /// fails and nothing is logged, so a misspelled parameter name reads as a
    /// disabled feature rather than as an error; the caller that requires the
    /// feature must check the same way.
    ///
    /// # Arguments
    ///
    /// * `req` - The request to read.
    /// * `param_name` - The name of the parameter.
    pub fn is_true(req: &dyn HttpRequest, param_name: &str) -> bool {
        Self::get_clean_param(req, param_name)
            .map(Self::is_true_value)
            .unwrap_or_default()
    }

    /// Returns whether a parameter value is one of the spellings of `true`.
    ///
    /// # Arguments
    ///
    /// * `value` - The value of the parameter.
    pub fn is_true_value(value: &str) -> bool {
        !value.is_empty()
            && (value.eq_ignore_ascii_case("true")
                || value.eq_ignore_ascii_case("t")
                || value.eq_ignore_ascii_case("1")
                || value.eq_ignore_ascii_case("enabled")
                || value.eq_ignore_ascii_case("y")
                || value.eq_ignore_ascii_case("yes")
                || value.eq_ignore_ascii_case("on"))
    }

    /// The attribute the filter chain binds the subject of the call under.
    pub const SHARED_SUBJECT_KEY: &'static str = "NextWebSubject";

    /// Returns the subject the call is served as.
    ///
    /// The lookup tries, in order: the subject bound to the current context; the
    /// subject a filter chain bound to the request under
    /// [`WebUtils::SHARED_SUBJECT_KEY`]; a [`WebDelegatingSubject`] a previous
    /// filter left under the `NextSubject` attribute; and, when none of them is
    /// there, a new anonymous subject over a default security manager.
    ///
    /// The fallback exists so that a filter running outside the proxy still has
    /// a subject to ask, but it is the result a caller must not mistake for a
    /// logged-in one: that subject is not authenticated and holds no principal,
    /// so a permission check against it has nothing to grant. The default
    /// manager of the fallback is also built per call, which allocates, so a hot
    /// path is expected to let the proxy bind the subject to the request first.
    ///
    /// # Arguments
    ///
    /// * `req` - The request whose attributes carry the subject of the chain.
    /// * `_resp` - Unused; kept for parity with the Shiro signature.
    pub async fn get_subject(
        req: &mut dyn HttpRequest,
        _resp: &mut dyn HttpResponse,
    ) -> Box<dyn Subject> {
        if let Some(subject) = crate::core::subject::subject_context_holder::current_subject() {
            return next_web_core::clone_box(subject.as_ref());
        }
        // The subject the filter chain is serving is the one the call was given,
        // which the proxy binds to the request before the chain runs.
        if let Some(next_web_core::any::AnyValue::BoxedValue(object)) =
            req.get_attribute(Self::SHARED_SUBJECT_KEY)
        {
            if let Some(subject) = (object.as_ref() as &dyn Any)
                .downcast_ref::<Arc<dyn crate::web::subject::web_subject::WebSubject>>()
            {
                let cloned: Box<dyn crate::web::subject::web_subject::WebSubject> =
                    next_web_core::clone_box(&**subject);

                return cloned;
            }
        }

        if let Some(subject) = req.get_attribute("NextSubject") {
            match subject {
                AnyValue::BoxedValue(obj) => {
                    if let Some(subject) = (obj as &dyn Any).downcast_ref::<WebDelegatingSubject>()
                    {
                        return Box::new(subject.clone());
                    }
                }
                _ => {}
            }
        }

        // Standalone filters without a proxy run with an anonymous subject.
        let manager = req.get_attribute(DEFAULT_WEB_DELEGATING_SUBJECT_KEY)
            .and_then(|value| value.to_value::<Arc<dyn crate::web::mgt::web_security_manager::WebSecurityManager>>())
            .unwrap_or_else(|| Arc::new(crate::web::mgt::default_web_security_manager::DefaultWebSecurityManager::default()));
        Box::new(WebDelegatingSubject::new(
            None, false, None, None, false, manager,
        ))
    }
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, http::Request};

    use super::WebUtils;

    fn request(uri: &str) -> Request<Body> {
        Request::builder()
            .uri(uri)
            .body(Body::empty())
            .expect("the request is built")
    }

    #[test]
    fn the_url_of_a_request_is_its_path_and_its_query() {
        let mut request = request("/orders/42?page=2&size=10");

        assert_eq!(
            WebUtils::get_request_url(&mut request),
            "/orders/42?page=2&size=10"
        );
    }

    #[test]
    fn a_parameter_is_read_as_the_request_carries_it() {
        // The value of a parameter is not percent-decoded by the request, which is
        // what Shiro's `getCleanParam` returns as well: it trims the value and
        // leaves the decoding to the caller that needs it.
        let request = request("/login?username=root");

        assert_eq!(
            WebUtils::get_clean_param(&request, "username"),
            Some("root")
        );
        assert_eq!(WebUtils::get_clean_param(&request, "missing"), None);
    }

    #[test]
    fn a_parameter_is_true_in_the_spellings_a_browser_sends() {
        for value in ["true", "TRUE", "t", "1", "enabled", "y", "yes", "on"] {
            let request = request(&format!("/x?flag={value}"));
            assert!(WebUtils::is_true(&request, "flag"), "value {value} is true");
        }

        for value in ["false", "0", "no", ""] {
            let request = request(&format!("/x?flag={value}"));
            assert!(
                !WebUtils::is_true(&request, "flag"),
                "value {value} is not true"
            );
        }

        let request = request("/x");
        assert!(!WebUtils::is_true(&request, "flag"));
    }
}
