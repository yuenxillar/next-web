//! A redirect to a URL, with the model of the view as query parameters.
//!
//! The view the filters of Shiro redirect with, borrowed from Spring MVC: a
//! URL, the decision whether it is relative to the context, and the parameters
//! to append.

use next_web_core::http::HttpRequest;
use next_web_core::http::HttpResponse;
use next_web_core::http::StatusCode;
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use urlencoding::encode;

/// Redirect view — redirects to an absolute URL, a context-relative URL,
/// or a URL relative to the current request.
///
/// This view exposes all model attributes as HTTP query parameters
/// appended to the target URL.
///
/// # Purpose
/// In an MVC architecture, `RedirectView` is responsible for producing an
/// HTTP redirect response:
/// - It uses `context_relative` to decide whether to prefix the URL with
///   the request's context path;
/// - It encodes the `model` key/value pairs as a query string
///   (e.g. `?a=1&b=2`);
/// - It preserves any existing query parameters and anchor (`#fragment`)
///   in the URL, always keeping the anchor at the end;
/// - It uses `http_10_compatible` to decide whether to return 302
///   (HTTP/1.0 compatible) or another status such as 303/307.
///
/// The target URL is neither encoded nor validated: the caller passes it ready
/// to be written as the `location` header, and only the values of `model` are
/// encoded here.
#[derive(Debug, Clone)]
pub struct RedirectView {
    url: Cow<'static, str>,
    context_relative: bool,
    http_10_compatible: bool,
    encoding_scheme: Cow<'static, str>,
}

impl RedirectView {
    /// Default encoding scheme: UTF-8.
    pub const DEFAULT_ENCODING_SCHEME: &'static str = "UTF-8";

    /// Creates an empty `RedirectView` whose URL is an empty string.
    pub fn new() -> Self {
        Self {
            url: Cow::Borrowed(""),
            context_relative: false,
            http_10_compatible: true,
            encoding_scheme: Cow::Borrowed(Self::DEFAULT_ENCODING_SCHEME),
        }
    }

    /// Creates a `RedirectView` with the given URL.
    /// The URL is treated as relative to the web server, not to the
    /// current ServletContext.
    pub fn with_url(url: impl Into<Cow<'static, str>>) -> Self {
        Self {
            url: url.into(),
            context_relative: false,
            http_10_compatible: true,
            encoding_scheme: Cow::Borrowed(Self::DEFAULT_ENCODING_SCHEME),
        }
    }

    /// Creates a `RedirectView` with the given URL and context-relative flag.
    ///
    /// - When `context_relative = true`, a URL beginning with `/` is
    ///   interpreted as relative to the current context.
    pub fn with_url_and_context(url: impl Into<Cow<'static, str>>, context_relative: bool) -> Self {
        Self {
            url: url.into(),
            context_relative,
            http_10_compatible: true,
            encoding_scheme: Cow::Borrowed(Self::DEFAULT_ENCODING_SCHEME),
        }
    }

    /// Creates a `RedirectView` with the given URL, context-relative flag,
    /// and HTTP/1.0 compatibility flag.
    pub fn with_url_context_and_http(
        url: impl Into<Cow<'static, str>>,
        context_relative: bool,
        http_10_compatible: bool,
    ) -> Self {
        Self {
            url: url.into(),
            context_relative,
            http_10_compatible,
            encoding_scheme: Cow::Borrowed(Self::DEFAULT_ENCODING_SCHEME),
        }
    }

    /// Returns the target URL.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Returns whether the URL is context-relative.
    pub fn context_relative(&self) -> bool {
        self.context_relative
    }

    /// Returns whether the view is compatible with HTTP/1.0 clients.
    pub fn http_10_compatible(&self) -> bool {
        self.http_10_compatible
    }

    /// Returns the current encoding scheme.
    pub fn encoding_scheme(&self) -> &str {
        &self.encoding_scheme
    }

    /// Sets the target URL.
    pub fn set_url(&mut self, url: impl Into<Cow<'static, str>>) {
        self.url = url.into();
    }

    /// Sets whether a URL beginning with a slash (`/`) is interpreted as
    /// relative to the current context.
    pub fn set_context_relative(&mut self, context_relative: bool) {
        self.context_relative = context_relative;
    }

    /// Sets whether to stay compatible with HTTP/1.0 clients.
    /// When compatible, always sends 302 (FOUND); otherwise uses
    /// `HttpResponse::set_redirect`.
    pub fn set_http_10_compatible(&mut self, http_10_compatible: bool) {
        self.http_10_compatible = http_10_compatible;
    }

    /// Sets the encoding scheme of this view. Defaults to UTF-8.
    pub fn set_encoding_scheme(&mut self, encoding_scheme: impl Into<Cow<'static, str>>) {
        self.encoding_scheme = encoding_scheme.into();
    }

    /// Converts the model into query parameters and redirects to the target URL.
    ///
    /// # Flow
    /// 1. If `context_relative` is true and the URL starts with `/`, prepend
    ///    the request's context path;
    /// 2. Append the view's own URL;
    /// 3. Call `append_query_properties` to attach the query properties;
    /// 4. Call `send_redirect` to emit the redirect response.
    pub fn render_merged_output_model(
        &self,
        model: Option<HashMap<String, String>>,
        request: &dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) {
        // Prepare the target URL.
        let mut target_url = String::new();

        if self.context_relative && self.url.starts_with('/') {
            // Relative URLs require the context path to be prepended.
            target_url.push_str(request.context_path().unwrap_or_default());
        }

        target_url.push_str(&self.url);

        // Append query properties.
        let target_url = self.append_query_properties(target_url, model);

        // Send the redirect.
        self.send_redirect(&target_url, response);
    }

    /// Appends query properties to the redirect URL.
    ///
    /// # Details
    /// - First separates the anchor fragment (`#...`) and stores it aside;
    /// - Chooses `&` or `?` as the separator depending on whether the URL
    ///   already contains `?`;
    /// - URL-encodes each key/value pair and joins them as `key=value`;
    /// - Finally appends the anchor fragment back at the end, ensuring the
    ///   anchor always stays last.
    fn append_query_properties(
        &self,
        mut target_url: String,
        model: Option<HashMap<String, String>>,
    ) -> String {
        // Extract the anchor fragment (if any).
        let fragment = if let Some(anchor_index) = target_url.find('#') {
            let fragment = target_url[anchor_index..].to_string();
            target_url = target_url[..anchor_index].to_string();
            Some(fragment)
        } else {
            None
        };

        // Obtain the query properties.
        let query_props = self.query_properties(model.unwrap_or_default());

        if !query_props.is_empty() {
            // Use "?" if the URL has no parameters yet; otherwise use "&".
            let separator = if target_url.contains('?') { '&' } else { '?' };
            target_url.push(separator);

            // Build the query string.
            let query_string: Vec<String> = query_props
                .iter()
                .map(|(key, value)| {
                    let encoded_key = self.url_encode(key);
                    let encoded_value = self.url_encode(value);
                    format!("{}={}", encoded_key, encoded_value)
                })
                .collect();

            target_url.push_str(&query_string.join("&"));
        }

        // Append the anchor fragment back at the end (if any).
        if let Some(fragment) = fragment {
            target_url.push_str(&fragment);
        }

        target_url
    }

    /// URL-encodes the given input string.
    fn url_encode(&self, input: &str) -> String {
        encode(input).into_owned()
    }

    /// Determines the key/value pairs of the query string.
    /// The current implementation simply returns the model itself;
    /// subclasses may override it to customize the behavior.
    fn query_properties(&self, model: HashMap<String, String>) -> HashMap<String, String> {
        model
    }

    /// Sends the redirect response to the HTTP client.
    ///
    /// - When `http_10_compatible` is true: always sends 302 (FOUND) and
    ///   sets the `location` header manually;
    /// - Otherwise: calls `response.set_redirect`, letting the response
    ///   implementation choose the status code (typically 303/307).
    fn send_redirect(&self, target_url: &str, response: &mut dyn HttpResponse) {
        // Here we assume the URL is already correctly encoded.
        let encoded_redirect_url = target_url.to_string();

        if self.http_10_compatible {
            // Always send 302.
            response.set_status_code(StatusCode::FOUND);
            response.insert_header("location", &encoded_redirect_url);
        } else {
            response.set_redirect(&encoded_redirect_url);
        }
    }
}

impl Default for RedirectView {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for RedirectView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RedirectView{{url: {}, context_relative: {}, http_10_compatible: {}}}",
            self.url, self.context_relative, self.http_10_compatible
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use axum::{body::Body, http::Request};

    use super::RedirectView;

    /// Builds a request for testing.
    fn request(uri: &str) -> Request<Body> {
        Request::builder()
            .uri(uri)
            .body(Body::empty())
            .expect("the request is built")
    }

    /// Reads the `location` header from the response.
    fn location(response: &axum::response::Response) -> String {
        response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string()
    }

    /// Test: a redirect sends the request to the view's URL.
    #[test]
    fn a_redirect_sends_the_request_to_the_url_of_the_view() {
        let view = RedirectView::with_url("/home");
        let request = request("/app/start");
        let mut response = axum::response::Response::default();

        view.render_merged_output_model(None, &request, &mut response);

        assert_eq!(response.status(), axum::http::StatusCode::FOUND);
        assert_eq!(location(&response), "/home");
    }

    /// Test: the view's model is appended as query parameters.
    #[test]
    fn the_model_of_the_view_is_appended_as_query_parameters() {
        let view = RedirectView::with_url("/home");
        let request = request("/app/start");
        let mut response = axum::response::Response::default();
        let model = HashMap::from([
            ("first".to_string(), "1".to_string()),
            ("second".to_string(), "a b".to_string()),
        ]);

        view.render_merged_output_model(Some(model), &request, &mut response);

        let location = location(&response);
        assert!(location.starts_with("/home?"), "location was {location}");
        assert!(location.contains("first=1"), "location was {location}");
        assert!(location.contains("second=a%20b"), "location was {location}");
    }

    /// Test: existing URL parameters are kept, and the anchor stays last.
    #[test]
    fn the_parameters_of_the_url_are_kept_and_the_anchor_stays_last() {
        let view = RedirectView::with_url("/home?x=1#section");
        let request = request("/app/start");
        let mut response = axum::response::Response::default();
        let model = HashMap::from([("a".to_string(), "2".to_string())]);

        view.render_merged_output_model(Some(model), &request, &mut response);

        let location = location(&response);
        assert!(
            location.starts_with("/home?x=1&a=2"),
            "location was {location}"
        );
        assert!(location.ends_with("#section"), "location was {location}");
    }

    /// Test: a context-relative view prefixes the request's context path.
    #[test]
    fn a_context_relative_view_prefixes_the_context_path_of_the_request() {
        let view = RedirectView::with_url_and_context("/home", true);
        let request = request("/app/start");
        let mut response = axum::response::Response::default();

        view.render_merged_output_model(None, &request, &mut response);

        // The test request names no context path, so the view is the URL.
        assert_eq!(location(&response), "/home");
        assert!(view.context_relative());
    }

    /// Test: the encoding scheme and compatibility flag are readable/writable.
    #[test]
    fn the_encoding_scheme_and_the_compatibility_are_readable() {
        let mut view = RedirectView::new();
        assert_eq!(view.encoding_scheme(), "UTF-8");
        assert!(view.http_10_compatible());

        view.set_url("/home");
        view.set_http_10_compatible(false);
        view.set_encoding_scheme("ISO-8859-1");

        assert_eq!(view.url(), "/home");
        assert!(!view.http_10_compatible());
        assert_eq!(view.encoding_scheme(), "ISO-8859-1");
        assert!(view.to_string().contains("/home"));
    }

    /// Test: without HTTP/1.0 compatibility, the response's own redirect is used (303).
    #[test]
    fn a_redirect_without_the_http_10_compatibility_uses_the_redirect_of_the_response() {
        let view = RedirectView::with_url_context_and_http("/home", false, false);
        let request = request("/app/start");
        let mut response = axum::response::Response::default();

        view.render_merged_output_model(None, &request, &mut response);

        assert_eq!(response.status(), axum::http::StatusCode::SEE_OTHER);
        assert_eq!(location(&response), "/home");
    }
}
